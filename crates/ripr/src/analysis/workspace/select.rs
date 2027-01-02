use super::super::AnalysisMode;
use super::classify::package_root;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// Depth bound for the module-context closure. Real parent chains nest a
/// handful of levels; anything past this bound stops pulling parents and
/// fails closed (their children keep their standalone roles).
const MAX_MODULE_CONTEXT_DEPTH: usize = 32;

/// Pre-#2970 selection entry, kept for the selection test matrix: identical
/// to [`select_rust_files_for_mode_with_dependent_packages`] with no
/// dependent roots. The workspace module re-exports only the expansion-aware
/// form, so this wrapper exists under `cfg(test)` alone.
#[cfg(test)]
fn select_rust_files_for_mode(
    all_files: &[PathBuf],
    changed_rust_files: &[PathBuf],
    mode: AnalysisMode,
    include_unchanged_tests: bool,
) -> Vec<PathBuf> {
    select_rust_files_for_mode_with_dependent_packages(
        all_files,
        changed_rust_files,
        mode,
        include_unchanged_tests,
        &BTreeSet::new(),
        &[],
    )
}

/// The package-narrowing selection with the reverse-dependency expansion of
/// the package scope (#2970 slice C): `dependent_package_roots` carries the
/// package roots that reach a changed package through path dependencies, so
/// the Draft/Fast package narrowing also indexes the tests of dependent
/// crates instead of dropping them from scope. Expansion only ever adds
/// packages; Instant's changed-files-only and Deep's whole-workspace
/// selections ignore it, as does every branch without package narrowing.
/// Ready indexes the whole workspace when the diff names at least one Rust
/// file, and indexes nothing when it names none (#10353), matching Instant/
/// Draft/Fast so a docs-only diff does not scan workspace Rust.
pub(crate) fn select_rust_files_for_mode_with_dependent_packages(
    all_files: &[PathBuf],
    changed_rust_files: &[PathBuf],
    mode: AnalysisMode,
    include_unchanged_tests: bool,
    dependent_package_roots: &BTreeSet<String>,
    manifest_dir_prefixes: &[String],
) -> Vec<PathBuf> {
    let changed_existing = changed_existing_files(all_files, changed_rust_files);
    if matches!(mode, AnalysisMode::Instant) || !include_unchanged_tests {
        return with_module_context_files(all_files, changed_existing);
    }

    // A docs-only (or otherwise non-Rust) diff has no analyzable Rust file.
    // Ready must not index the workspace just to name limitations about files
    // the run never needed (#10353). Deep keeps the whole-workspace scan even
    // with an empty changed set.
    if matches!(mode, AnalysisMode::Ready) && changed_rust_files.is_empty() {
        return Vec::new();
    }

    if matches!(mode, AnalysisMode::Deep | AnalysisMode::Ready) {
        return sorted_unique(all_files.iter().cloned());
    }

    // Ownership for a path with no heuristic root (custom Cargo target
    // paths such as `b/lib/core.rs`) is the nearest discovered manifest
    // directory: the longest matching prefix, so a nested crate never
    // claims its parent's files.
    let manifest_owner = |file: &PathBuf| -> Option<&String> {
        let normalized = file.to_string_lossy().replace('\\', "/");
        manifest_dir_prefixes
            .iter()
            .filter(|prefix| normalized.starts_with(prefix.as_str()))
            .max_by_key(|prefix| prefix.len())
    };
    // A changed `[lib] path = "lib/foo.rs"` root has no heuristic root
    // either; its manifest owner keeps the package narrowing (and the
    // package's tests) in scope instead of falling back to changed files
    // only, which left every test unindexed.
    let package_roots = changed_rust_files
        .iter()
        .filter_map(|path| package_root(path).or_else(|| manifest_owner(path).cloned()))
        .collect::<Vec<_>>();
    // #3616 review: custom-target changed files can carry no heuristic root
    // while the expansion still attributed dependent packages, so the
    // dependent roots alone must keep the package narrowing alive. With
    // neither set the fallback to changed files only stands.
    if package_roots.is_empty() && dependent_package_roots.is_empty() {
        return with_module_context_files(all_files, changed_existing);
    }

    let package_files = all_files.iter().filter(|file| {
        if let Some(root) = package_root(file) {
            package_roots.iter().any(|changed| changed == &root)
                || dependent_package_roots.contains(&root)
        } else {
            // #3616 review: a file with no heuristic root can still belong
            // to a changed or expanded dependent package (custom Cargo
            // target paths such as `b/lib/core.rs`). Ownership is the
            // nearest discovered manifest directory — the same
            // longest-prefix rule the expansion seeding used — so a nested
            // crate inside a dependent does not leak into scope unless the
            // nested manifest is itself a dependent (#3616 review, second
            // round).
            let Some(owner) = manifest_owner(file) else {
                return false;
            };
            package_roots.contains(owner) || dependent_package_roots.contains(owner)
        }
    });
    with_module_context_files(
        all_files,
        union_with_changed_spelling(package_files.cloned(), changed_existing, |path| {
            crate::analysis::diff::diff_path_identity_key(path)
        }),
    )
}

/// Package files plus the changed files, one entry per file identity
/// (#8419). On macOS a git NFC path and the walked NFD name are one file;
/// keeping both indexed it twice under two spellings. The changed file keeps
/// git's spelling, as Instant does, so findings stay on the diff identity.
/// Linux and Windows keys keep byte-distinct names distinct.
fn union_with_changed_spelling(
    package_files: impl IntoIterator<Item = PathBuf>,
    changed_existing: Vec<PathBuf>,
    key: impl Fn(&Path) -> String,
) -> Vec<PathBuf> {
    let changed_keys: BTreeSet<String> = changed_existing.iter().map(|path| key(path)).collect();
    sorted_unique(
        package_files
            .into_iter()
            .filter(|file| !changed_keys.contains(&key(file)))
            .chain(changed_existing),
    )
}

/// Extends a narrowed selection with the default-layout module parents of
/// the selected files (#3533): role composition derives a child file's
/// context from the declaration in its parent, so a changed-files-only index
/// that omits an unchanged parent leaves test-only helpers as production
/// subjects. Candidates are plain members of the workspace list — no disk
/// access, deterministic, depth-bounded — and files already selected are
/// never duplicated. `#[path]` redirections from files outside the default
/// layouts stay invisible in narrowed modes (fail closed: no composed role).
pub(crate) fn with_module_context_files(
    all_files: &[PathBuf],
    selected: Vec<PathBuf>,
) -> Vec<PathBuf> {
    if selected.len() >= all_files.len() {
        return selected;
    }
    // Equal paths count once, and the last spelling given stays.
    let mut result = selected;
    result.sort();
    result.dedup_by(|later, kept| {
        let same = later == kept;
        if same {
            std::mem::swap(later, kept);
        }
        same
    });
    let known: HashSet<&Path> = all_files.iter().map(PathBuf::as_path).collect();
    let selected: HashSet<&Path> = result.iter().map(PathBuf::as_path).collect();
    let mut added: HashSet<PathBuf> = HashSet::new();
    // The candidates of a file depend on its declaring directory alone, so the
    // files of one directory ask once.
    let mut asked: HashSet<PathBuf> = HashSet::new();
    let mut frontier: Vec<PathBuf> = Vec::new();
    for file in &result {
        note_directory(file, &mut asked, &mut frontier);
    }
    for _ in 0..MAX_MODULE_CONTEXT_DEPTH {
        let mut next = Vec::new();
        for candidate in frontier.iter().flat_map(|dir| declaring_candidates(dir)) {
            if known.contains(candidate.as_path())
                && !selected.contains(candidate.as_path())
                && !added.contains(&candidate)
            {
                note_directory(&candidate, &mut asked, &mut next);
                added.insert(candidate);
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    if !added.is_empty() {
        result.extend(added);
        result.sort();
    }
    result
}

/// The default-layout files that can declare `mod <name>;` resolving to
/// `file` (#3533). Default resolution looks for `<module-dir>/<name>.rs` and
/// `<module-dir>/<name>/mod.rs` under the declaring file's module directory,
/// so the candidate declaring files are the module-directory files of
/// `file`'s own directory plus the sibling stem file:
/// `src/foo/tests.rs` is declared by `src/foo/mod.rs`, `src/foo/lib.rs`,
/// `src/foo/main.rs`, or `src/foo.rs`; a `mod.rs` child
/// (`src/foo/tests/mod.rs`) is declared from the parent directory instead.
pub(crate) fn module_parent_candidates(file: &Path) -> Vec<PathBuf> {
    declaring_directory(file).map_or_else(Vec::new, declaring_candidates)
}

/// Adds the declaring directory of `file` to `new` the first time it is met.
fn note_directory(file: &Path, asked: &mut HashSet<PathBuf>, new: &mut Vec<PathBuf>) {
    if let Some(directory) = declaring_directory(file)
        && !asked.contains(directory)
    {
        asked.insert(directory.to_path_buf());
        new.push(directory.to_path_buf());
    }
}

/// The directory whose module files can declare `file`.
fn declaring_directory(file: &Path) -> Option<&Path> {
    let named = |directory: &&Path| !directory.as_os_str().is_empty();
    let directory = file.parent().filter(named)?;
    if file.file_name().is_some_and(|name| name == "mod.rs") {
        directory.parent().filter(named)
    } else {
        Some(directory)
    }
}

fn declaring_candidates(declaring_directory: &Path) -> Vec<PathBuf> {
    #[cfg(test)]
    DIRECTORIES_ASKED.with(|asked| asked.set(asked.get() + 1));
    // Candidates are built by string join, not `Path::join`, so the
    // constructed identities keep the workspace list's forward-slash form
    // and compare equal to its members on every platform.
    let join =
        |directory: &Path, name: &str| PathBuf::from(format!("{}/{}", directory.display(), name));
    let mut candidates = vec![
        join(declaring_directory, "mod.rs"),
        join(declaring_directory, "lib.rs"),
        join(declaring_directory, "main.rs"),
    ];
    if let Some(stem) = declaring_directory.file_stem()
        && let Some(parent) = declaring_directory
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
    {
        candidates.push(join(parent, &format!("{}.rs", stem.to_string_lossy())));
    }
    candidates
}

#[cfg(test)]
thread_local! {
    /// Directories whose module files were looked up on this thread.
    static DIRECTORIES_ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn changed_existing_files(all_files: &[PathBuf], changed_rust_files: &[PathBuf]) -> Vec<PathBuf> {
    changed_existing_files_with(all_files, changed_rust_files, |path| {
        crate::analysis::diff::diff_path_identity_key(path)
    })
}

/// Walk-membership for changed diff paths. `key` is injected so the macOS
/// NFC/NFD fold can run on Linux (#8419). Returns the git-spelled changed
/// path so Instant indexes the diff identity; display stays git's bytes
/// (#7937).
fn changed_existing_files_with(
    all_files: &[PathBuf],
    changed_rust_files: &[PathBuf],
    key: impl Fn(&Path) -> String,
) -> Vec<PathBuf> {
    sorted_unique(
        changed_rust_files
            .iter()
            .filter(|changed| {
                let changed_key = key(changed);
                all_files.iter().any(|file| key(file) == changed_key)
            })
            .cloned(),
    )
}

fn sorted_unique(files: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out = files.into_iter().collect::<Vec<_>>();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests;
