//! Python project auto-detection for configuration defaults.
//!
//! This module also owns the canonical Python discovery predicates
//! (#3672): the excluded-directory authority and the generated-name
//! authority. Project detection, diff workspace collection, repo
//! discovery, and repo role classification all consume these helpers, so
//! the four surfaces cannot drift apart.

use std::path::Path;

pub(crate) const PYTHON_PROJECT_MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "pytest.ini",
    "tox.ini",
    "noxfile.py",
];
/// Root directories whose detectable Python source enables the preview with
/// no marker file. `test` (singular) is the unittest-era spelling of
/// `tests`, still used by packages such as `tabulate`; a project with
/// neither a marker file nor root source would otherwise read "Python not
/// enabled" on its first check (#17738).
pub(crate) const PYTHON_SOURCE_DIR_MARKERS: &[&str] = &["src", "tests", "test"];

/// Files whose pytest settings decide which tests pytest collects
/// (`testpaths`, `python_files`, `addopts --ignore`, ...): the inifile
/// candidates the Python collection pass reads in every directory of a test
/// file's chain. An edit to one can move a finding with no source change, so
/// the editor server refreshes on it (#18067).
pub(crate) const PYTEST_CONFIG_FILE_NAMES: &[&str] = &[
    "pytest.toml",
    ".pytest.toml",
    "pytest.ini",
    ".pytest.ini",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
];

/// Directory components excluded from Python discovery, by family (#3672):
///
/// - repository and tooling state: `.git`, `target`, `node_modules`,
///   `.ripr`, `.direnv`;
/// - environment: `.venv`, `venv`, `env`, `site-packages`;
/// - cache: `__pycache__`, `.pytest_cache`, `.mypy_cache`;
/// - build output and test tooling: `.tox`, `.nox`, `dist`, `build`.
///
/// The `vendor` family ([`PYTHON_VENDOR_DIR`]) is intentionally not part of
/// this table: repo discovery must keep walking vendor trees, so the
/// vendor exclusion lives in [`is_python_excluded_dir_everywhere`] instead.
pub(crate) const PYTHON_EXCLUDED_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".ripr",
    ".direnv",
    "__pycache__",
    ".venv",
    "venv",
    "env",
    ".tox",
    ".nox",
    "site-packages",
    ".pytest_cache",
    ".mypy_cache",
    "dist",
    "build",
];

/// The vendored third-party dependency directory family (#3672). Vendored
/// Python is not project or production source.
pub(crate) const PYTHON_VENDOR_DIR: &str = "vendor";

/// Whether a directory component is excluded from every Python discovery
/// surface (#3672): project detection, diff workspace collection, and repo
/// role classification.
///
/// This includes the [`PYTHON_VENDOR_DIR`] family: vendored Python is not
/// project or production source, so no surface treats it as either.
pub(crate) fn is_python_excluded_dir_everywhere(name: &str) -> bool {
    PYTHON_EXCLUDED_DIRS.contains(&name) || name == PYTHON_VENDOR_DIR
}

/// Whether a directory component is pruned from the Python repo discovery
/// walk (#3672).
///
/// Derived from the same [`PYTHON_EXCLUDED_DIRS`] authority as
/// [`is_python_excluded_dir_everywhere`], but deliberately does NOT prune
/// `vendor`: repo discovery keeps walking vendor trees so their files are
/// discovered and counted as typed excluded-role inputs
/// (`ExcludedEnvironment`) instead of silently vanishing from the run
/// accounting. Environment, cache, and build subtrees are pruned at
/// directory granularity and contribute no file count.
#[cfg(any(test, feature = "lang-python"))]
pub(crate) fn is_python_dir_pruned_from_repo_discovery(name: &str) -> bool {
    PYTHON_EXCLUDED_DIRS.contains(&name)
}

/// Path-level form of [`is_python_excluded_dir_everywhere`] (#3672): true
/// when ANY component of `path` is a member of [`PYTHON_EXCLUDED_DIRS`] or
/// equals [`PYTHON_VENDOR_DIR`].
///
/// Diff-mode production inputs exclude these subtrees entirely, consistent
/// with the workspace-collection exclusion: the diff workspace walk prunes
/// them at directory granularity, so a changed file under one of them can
/// never be backed by workspace facts. Diff analysis consults this authority
/// before counting a changed subject, the same way it consults the
/// generated-name authority — otherwise the report denominator counts a
/// file the adapter cannot inspect.
///
/// As with the generated-name path authority, a component that cannot be
/// read as UTF-8 is never compared against the UTF-8 table literals and is
/// therefore not excluded by this predicate.
pub(crate) fn is_detectable_excluded_python_path(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(is_python_excluded_dir_everywhere)
    })
}

/// Directory components whose Python files are type-checker examples, not
/// runtime code: mypy/pyright fixtures such as attrs' `typing_tests/`
/// (#17404). Nothing runs them under a test runner, so "add a test that
/// calls it" is wrong advice.
const PYTHON_TYPE_CHECK_EXAMPLE_DIRS: &[&str] = &["typing_tests"];

/// File names that configure a build or task runner rather than ship
/// product behavior (#17404). `setup.py` is run by packaging tools and
/// `noxfile.py` by nox; no test imports either. Only the repository-root
/// file counts: packages ship runtime modules with these names (Home
/// Assistant's `homeassistant/setup.py`, `src/<pkg>/setup.py` helpers), and
/// a path alone cannot tell a nested project's build script from such a
/// module, so a nested one stays a finding subject.
const PYTHON_BUILD_SCRIPT_NAMES: &[&str] = &["setup.py", "noxfile.py"];

/// Directory names that hold a Sphinx documentation project, whose
/// `conf.py` is read by the docs build (#17404).
const PYTHON_DOCS_DIRS: &[&str] = &["docs", "doc"];

/// Whether a changed Python file is refused as a finding subject while
/// staying in the workspace walk (#17404): a Sphinx `conf.py` under a
/// `docs`/`doc` directory, a file under a type-check example directory
/// ([`PYTHON_TYPE_CHECK_EXAMPLE_DIRS`]), or a repository-root build script
/// ([`PYTHON_BUILD_SCRIPT_NAMES`]).
///
/// Like the TypeScript docs-site and tool-config rule (#13088, #15947) this
/// is diff-only: the workspace walk keeps reading these files. The diff loop
/// and the pipeline's admitted-diff measure share this one answer; each
/// applies the `[languages.python] handwritten_files` opt-in, so a script
/// with real, tested logic can be admitted again. Near-misses stay ordinary
/// source: `src/conf.py`, `docs/api.py`, `typing_tests_helpers/x.py`,
/// `my_setup.py`, and any `setup.py`/`noxfile.py` below the root.
pub(crate) fn is_python_non_product_path(path: &Path) -> bool {
    let file_name = path.file_name().and_then(|name| name.to_str());
    if file_name.is_some_and(|name| PYTHON_BUILD_SCRIPT_NAMES.contains(&name))
        && is_repository_root_file(path)
    {
        return true;
    }
    let mut directories = path.components().rev().skip(1);
    if file_name == Some("conf.py")
        && directories.clone().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(|name| PYTHON_DOCS_DIRS.contains(&name))
        })
    {
        return true;
    }
    directories.any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| PYTHON_TYPE_CHECK_EXAMPLE_DIRS.contains(&name))
    })
}

/// Whether a repository-relative path names a file directly in the root:
/// one normal component after any leading `./`.
fn is_repository_root_file(path: &Path) -> bool {
    let mut normal = path
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir));
    matches!(normal.next(), Some(std::path::Component::Normal(_))) && normal.next().is_none()
}

/// Whether an exact normalized repository-relative declaration admits this
/// path past the built-in excluded-directory conventions (#7386).
///
/// Declarations are stored strings: `[languages.python] handwritten_files`
/// entries, exact paths only, no globs, parse-time `/`-normalized. The
/// candidate side uses the shared separator rule
/// (`path_identity_key_on(path, cfg!(windows), false)`): `\` is a separator
/// only on Windows, and matching does not case-fold, so exact-entry
/// semantics stay. A non-UTF-8 candidate is never admitted.
pub(crate) fn is_declared_handwritten_python_path(declared: &[String], path: &Path) -> bool {
    let normalized = crate::output::path::path_identity_key_on(path, cfg!(windows), false);
    declared.iter().any(|entry| entry == &normalized)
}

/// Whether any declared hand-written Python path lives under `dir`.
///
/// `dir` is a repository-relative candidate path. Declarations are stored
/// strings (parse-time `/`-normalized); the candidate side uses the shared
/// separator rule (`path_identity_key_on(dir, cfg!(windows), false)`), not
/// ad hoc `\` rewriting. The diff workspace walk consults this before
/// pruning an excluded-name directory: a declared hand-written file keeps
/// its ancestor directories reachable so the file can be read and indexed
/// (#7386).
#[cfg(any(test, feature = "lang-python"))]
pub(crate) fn declared_python_handwritten_under(declared: &[String], dir: &Path) -> bool {
    let mut prefix = crate::output::path::path_identity_key_on(dir, cfg!(windows), false);
    if !prefix.is_empty() && !prefix.ends_with('/') {
        prefix.push('/');
    }
    declared.iter().any(|entry| entry.starts_with(&prefix))
}

pub(crate) fn detect_python_project(root: &Path) -> bool {
    PYTHON_PROJECT_MARKERS
        .iter()
        .any(|marker| root.join(marker).is_file())
        || root_contains_detectable_python(root)
        || PYTHON_SOURCE_DIR_MARKERS
            .iter()
            .any(|marker| dir_contains_python_source(&root.join(marker), true))
}

/// [`detect_python_project`] with every filesystem entry charged to `step`
/// (entry budget plus cancellation), so a caller that already bounds its
/// walk is not exposed to an unbounded preflight walk first (#16387). The
/// project-marker check itself reads no directory entries and stays free.
fn detect_python_project_bounded(root: &Path, step: &mut impl FnMut() -> bool) -> bool {
    PYTHON_PROJECT_MARKERS
        .iter()
        .any(|marker| root.join(marker).is_file())
        || dir_contains_python_source_bounded(root, false, step)
        || PYTHON_SOURCE_DIR_MARKERS
            .iter()
            .any(|marker| dir_contains_python_source_bounded(&root.join(marker), true, step))
}

/// Project-marker files that make a nested directory a Python package root.
/// Narrower than [`PYTHON_PROJECT_MARKERS`]: `requirements.txt`, `tox.ini` and
/// `noxfile.py` appear in docs and tooling directories that are not packages
/// (but see [`is_python_service_dir`]).
pub(crate) const NESTED_PYTHON_PACKAGE_MARKERS: &[&str] =
    &["pyproject.toml", "setup.py", "setup.cfg", "pytest.ini"];
const NESTED_PYTHON_PACKAGE_MAX_DEPTH: usize = 3;
const NESTED_PYTHON_PACKAGE_MAX_REPORTED: usize = 8;

/// Python package roots below `root` (monorepo layout), as sorted
/// root-relative paths. Bounded by depth and count; environment, cache and
/// build directories are skipped, and a package root is not descended into.
/// Empty when `root` itself is already a Python project, so the hint never
/// competes with root detection. Presence-only: no file content is read.
#[cfg(test)]
pub(super) fn nested_python_package_roots(root: &Path) -> Vec<std::path::PathBuf> {
    nested_python_package_roots_bounded(root, &mut || {
        crate::analysis::cancellation::checkpoint().is_ok()
    })
}

pub(super) fn nested_python_package_roots_bounded(
    root: &Path,
    step: &mut impl FnMut() -> bool,
) -> Vec<std::path::PathBuf> {
    if detect_python_project_bounded(root, step) {
        return Vec::new();
    }
    let mut found = Vec::new();
    collect_nested_python_roots(root, Path::new(""), 1, &|_| false, &mut found, step);
    found.sort();
    found.truncate(NESTED_PYTHON_PACKAGE_MAX_REPORTED);
    found
}

/// Directories that hold sample, test or documentation projects. A Python
/// package inside one says nothing about the repository's own languages, so
/// it does not turn Python on below a Rust or web root (#22769).
const NESTED_PYTHON_SUPPORT_DIRS: &[&str] = &[
    "bench",
    "benches",
    "benchmark",
    "benchmarks",
    "doc",
    "docs",
    "example",
    "examples",
    "sample",
    "samples",
    "template",
    "templates",
    "test",
    "tests",
    "third-party",
    "third_party",
];

/// Whether a Python package sits below `root` outside every support directory
/// ([`NESTED_PYTHON_SUPPORT_DIRS`] and fixture or data trees), whatever other
/// language the root holds (#22769). `false` when `root` itself is already a
/// Python project. Same depth and markers as
/// [`nested_python_package_roots_bounded`].
pub(super) fn has_nested_python_product_package(
    root: &Path,
    step: &mut impl FnMut() -> bool,
) -> bool {
    if detect_python_project_bounded(root, step) {
        return false;
    }
    let mut found = Vec::new();
    collect_nested_python_roots(
        root,
        Path::new(""),
        1,
        &is_nested_python_support_dir,
        &mut found,
        step,
    );
    !found.is_empty()
}

/// Whether `dir` holds a service that is run from its own `requirements.txt`
/// (#23620): Python source below a `src`, `tests` or `test` directory beside
/// it, or Django's `manage.py`. A docs or tooling directory has none of them.
fn is_python_service_dir(dir: &Path, step: &mut impl FnMut() -> bool) -> bool {
    dir.join("requirements.txt").is_file()
        && (dir.join("manage.py").is_file()
            || PYTHON_SOURCE_DIR_MARKERS
                .iter()
                .any(|marker| dir_contains_python_source_bounded(&dir.join(marker), true, step)))
}

fn is_nested_python_support_dir(name: &str) -> bool {
    NESTED_PYTHON_SUPPORT_DIRS
        .iter()
        .any(|dir| name.eq_ignore_ascii_case(dir))
        || super::preview_excluded::is_probable_fixture_or_data_path(Path::new(name))
}

/// Directories the nested package walk never enters.
fn is_nested_python_walk_skipped(name: &str) -> bool {
    name.starts_with('.')
        || is_python_excluded_dir_everywhere(name)
        || super::language_detection::is_skipped_walk_dir_name(name)
}

/// Path form of [`has_nested_python_product_package`], for the editor's file
/// events: whether `relative`, the components of a path below the root, names
/// a file the walk would look for: a package marker, or one of the files of a
/// service folder ([`is_python_service_dir`]). Presence-only.
pub(crate) fn is_nested_python_detection_input(relative: &[String]) -> bool {
    let Some((name, dirs)) = relative.split_last() else {
        return false;
    };
    let is_package_dir = |dirs: &[String]| {
        (1..=NESTED_PYTHON_PACKAGE_MAX_DEPTH).contains(&dirs.len())
            && !dirs
                .iter()
                .any(|dir| is_nested_python_walk_skipped(dir) || is_nested_python_support_dir(dir))
    };
    if is_package_dir(dirs)
        && (canonical_marker_name(NESTED_PYTHON_PACKAGE_MARKERS, name).is_some()
            || canonical_marker_name(&["requirements.txt", "manage.py"], name).is_some())
    {
        return true;
    }
    is_detectable_python_source_name(name)
        && dirs.iter().enumerate().any(|(at, dir)| {
            python_source_dir_marker_name(dir).is_some()
                && is_package_dir(&dirs[..at])
                && !dirs[at + 1..]
                    .iter()
                    .any(|below| is_python_excluded_dir_everywhere(below))
        })
}

fn collect_nested_python_roots(
    base: &Path,
    relative: &Path,
    depth: usize,
    skip: &dyn Fn(&str) -> bool,
    found: &mut Vec<std::path::PathBuf>,
    step: &mut impl FnMut() -> bool,
) {
    let Ok(entries) = std::fs::read_dir(base.join(relative)) else {
        return;
    };
    for entry in entries.flatten() {
        if !step() {
            return;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !file_type.is_dir() || is_nested_python_walk_skipped(name) || skip(name) {
            continue;
        }
        let child = relative.join(name);
        if NESTED_PYTHON_PACKAGE_MARKERS
            .iter()
            .any(|marker| base.join(&child).join(marker).is_file())
            || is_python_service_dir(&base.join(&child), step)
        {
            found.push(child);
        } else if depth < NESTED_PYTHON_PACKAGE_MAX_DEPTH {
            collect_nested_python_roots(base, &child, depth + 1, skip, found, step);
        }
    }
}

/// Canonical root project-marker file name for a candidate name. Marker
/// files are resolved through the filesystem by the detector, so on Windows
/// the comparison is case-insensitive. `None` when the name is not a marker.
pub(crate) fn python_project_marker_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(PYTHON_PROJECT_MARKERS, name)
}

/// Canonical root source-directory marker (`src`, `tests` or `test`) for a path
/// component, with the same platform rule as the marker files. The detector
/// resolves these directories through the filesystem, so detection state can
/// change when detectable Python source appears anywhere below them.
pub(crate) fn python_source_dir_marker_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(PYTHON_SOURCE_DIR_MARKERS, name)
}

/// Whether a file name is a detectable Python source file name: a `.py`
/// extension that is not a generated-file name, exactly as the recursive
/// detector compares names. Presence classification only — content is never
/// read.
pub(crate) fn is_detectable_python_source_name(name: &str) -> bool {
    is_python_source_name(name) && !is_detectable_generated_python_name(name)
}

/// Whether a root source-directory marker contains detectable Python source,
/// exactly as `detect_python_project` consumes it. Presence-only: the bound
/// value is this boolean, never a per-file enumeration.
pub(crate) fn source_dir_contains_detectable_python(root: &Path, marker: &str) -> bool {
    dir_contains_python_source(&root.join(marker), true)
}

fn canonical_marker_name<'a>(candidates: &[&'a str], name: &str) -> Option<&'a str> {
    canonical_marker_name_on(
        candidates,
        name,
        crate::output::path::host_paths_case_insensitive(),
    )
}

fn canonical_marker_name_on<'a>(
    candidates: &[&'a str],
    name: &str,
    case_insensitive: bool,
) -> Option<&'a str> {
    candidates.iter().copied().find(|candidate| {
        if case_insensitive {
            candidate.eq_ignore_ascii_case(name)
        } else {
            *candidate == name
        }
    })
}

/// Presence of regular, non-generated Python source directly at the root.
/// Reuses the project walk without descending into arbitrary child trees.
pub(crate) fn root_contains_detectable_python(root: &Path) -> bool {
    dir_contains_python_source(root, false)
}

fn dir_contains_python_source(dir: &Path, recursive: bool) -> bool {
    dir_contains_python_source_bounded(dir, recursive, &mut || true)
}

fn dir_contains_python_source_bounded(
    dir: &Path,
    recursive: bool,
    step: &mut impl FnMut() -> bool,
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if !step() {
            return false;
        }
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if recursive && file_type.is_dir() {
            if is_python_excluded_dir_everywhere(name) {
                continue;
            }
            if dir_contains_python_source_bounded(&path, true, step) {
                return true;
            }
        } else if file_type.is_file() && is_detectable_python_source_path(&path, name) {
            return true;
        }
    }
    false
}

/// The `.py` check runs on the entry path's extension — `Path::extension` is
/// byte-based, so a non-UTF-8 stem still detects exactly as the pre-refactor
/// detector did — while the generated-name exclusion applies only to the
/// UTF-8 name (a non-UTF-8 name can never match a generated suffix).
fn is_detectable_python_source_path(path: &Path, utf8_name: &str) -> bool {
    let is_python_source = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension == "py");
    is_python_source && !is_detectable_generated_python_name(utf8_name)
}

fn is_python_source_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension == "py")
}

/// Whether a UTF-8 file name belongs to a generated Python family (#3672).
///
/// The families are matched exactly, in both directions:
///
/// - suffix `_pb2.py` (protobuf) and `_pb2_grpc.py` (gRPC);
/// - suffix `.generated.py` and `_generated.py`;
/// - the historical `generated_` PREFIX, so `generated_client.py` matches
///   regardless of what follows the prefix, while `generated.py`,
///   `regenerated_client.py`, and `pb2.py` do not match.
///
/// One implementation serves project detection, diff analysis, and repo role
/// classification; there is no second table.
pub(crate) fn is_detectable_generated_python_name(name: &str) -> bool {
    name.ends_with("_pb2.py")
        || name.ends_with("_pb2_grpc.py")
        || name.ends_with(".generated.py")
        || name.ends_with("_generated.py")
        || name.starts_with("generated_")
}

/// Path form of [`is_detectable_generated_python_name`].
///
/// A non-UTF-8 file name can never match a generated family and is not
/// generated, exactly as both historical implementations classified it: the
/// suffix and prefix families are UTF-8 literals, and a name that cannot be
/// read as UTF-8 is never compared against them by lossy substitution.
pub(crate) fn is_detectable_generated_python_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_detectable_generated_python_name)
}

#[cfg(test)]
mod tests;
