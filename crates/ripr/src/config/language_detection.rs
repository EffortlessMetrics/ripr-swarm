//! Shallow language-marker detection shared by `doctor`, `first-pr` and the
//! Perl preview. Owned by `config` (typed configuration and language
//! detection) so `output` and `app` need not import a CLI adapter (#5193).

use std::path::Path;

use crate::analysis;
use crate::analysis::cancellation;
use crate::domain::LanguageId;

/// Default upper bound on filesystem entries inspected by workspace language
/// detection (#16387). Large enough that ordinary workspaces and monorepos
/// finish completely, while pathological scratch directories (for example a
/// multi-worktree `%TEMP%`) stop promptly and disclose that detection was
/// partial rather than walking unbounded.
pub(crate) const DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES: usize = 25_000;

/// Result of workspace language detection, including whether the walk hit its
/// entry budget before inspecting the whole tree (#16387).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LanguageDetectionOutcome {
    pub(crate) languages: Vec<LanguageId>,
    pub(crate) partial: bool,
    pub(crate) entries_visited: usize,
    pub(crate) entry_budget: usize,
}

struct WalkBudget {
    visited: usize,
    max_entries: usize,
    partial: bool,
    cancelled: bool,
}

impl WalkBudget {
    fn new(max_entries: usize) -> Self {
        Self {
            visited: 0,
            max_entries,
            partial: false,
            cancelled: false,
        }
    }

    fn stopped(&self) -> bool {
        self.cancelled || self.partial
    }

    /// Record one visited filesystem entry. Returns `false` when the walk must
    /// stop because cancellation was requested or the entry budget was reached.
    fn step(&mut self) -> bool {
        if self.stopped() {
            return false;
        }
        if cancellation::checkpoint().is_err() {
            self.cancelled = true;
            return false;
        }
        if self.visited >= self.max_entries {
            self.partial = true;
            return false;
        }
        self.visited += 1;
        true
    }
}

/// Visit entry-name extensions at the root and one level below it. Read
/// `src` explicitly so it remains visible even if the root cannot be listed.
fn any_shallow_extension(
    root: &Path,
    budget: &mut WalkBudget,
    mut matches: impl FnMut(&str) -> bool,
) -> bool {
    fn in_dir(dir: &Path, budget: &mut WalkBudget, visit: &mut impl FnMut(&Path) -> bool) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            if !budget.step() {
                return false;
            }
            if visit(&entry.path()) {
                return true;
            }
        }
        false
    }

    let mut visit = |path: &Path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(&mut matches)
    };
    let mut incomplete = true;
    if let Ok(entries) = std::fs::read_dir(root) {
        incomplete = false;
        for entry in entries {
            if !budget.step() {
                return false;
            }
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            let path = entry.path();
            // Entry names (including directories and dangling links) are markers.
            // Follow immediate directory links, but never descend a second level
            // or into skipped build/dependency directories.
            if visit(&path)
                || (path.is_dir()
                    && !is_skipped_walk_dir(&path)
                    && in_dir(&path, budget, &mut visit))
            {
                return true;
            }
        }
    }
    incomplete && !budget.stopped() && in_dir(&root.join("src"), budget, &mut visit)
}

fn shallow_has_file(root: &Path, name: &str) -> bool {
    root.join(name).exists() || root.join("src").join(name).exists()
}

fn has_typescript_config(root: &Path) -> bool {
    ["package.json", "tsconfig.json", "deno.json", "deno.jsonc"]
        .iter()
        .any(|name| shallow_has_file(root, name))
}

/// Nested Python package roots for a root that no other language claims
/// (#13618). The advisory can ask this independently of language detection.
pub(crate) fn nested_python_packages_unclaimed(root: &Path) -> Vec<std::path::PathBuf> {
    let mut budget = WalkBudget::new(DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES);
    nested_python_packages_if_unclaimed(
        root,
        |budget| {
            crate::domain::rust_markers_at(root)
                || has_typescript_config(root)
                || any_shallow_extension(root, budget, analysis::is_ts_js_source_extension)
        },
        &mut budget,
    )
}

/// Whether Python packages below `root` turn the Python adapter on when no
/// `enabled` list is set. At a root no other language claims, any package
/// does (#20828). Below a Rust or web root, a package outside test, sample
/// and documentation directories does (#22769).
pub(crate) fn nested_python_turns_adapter_on(root: &Path) -> bool {
    let mut budget = WalkBudget::new(DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES);
    super::python::has_nested_python_product_package(root, &mut || budget.step())
        || !nested_python_packages_unclaimed(root).is_empty()
}

fn nested_python_packages_if_unclaimed(
    root: &Path,
    rust_or_web: impl FnOnce(&mut WalkBudget) -> bool,
    budget: &mut WalkBudget,
) -> Vec<std::path::PathBuf> {
    // jsconfig owns a root for this purpose without detecting a language.
    if shallow_has_file(root, "jsconfig.json") || rust_or_web(budget) || budget.stopped() {
        return Vec::new();
    }
    super::python::nested_python_package_roots_bounded(root, &mut || budget.step())
}

/// Doctor reports Python packages under a Rust or web root, also those that do
/// not turn Python on ([`nested_python_turns_adapter_on`]), without requesting
/// Python runtime probes.
/// Spend only the entries remaining after root detection. Keep its original
/// scope separate so that a listing cutoff cannot alter a core check.
///
/// The entries that remain are those of a fresh allowance (#21979): both walks
/// read the same tree, so one count for the two would call a tree partly read
/// at half its size.
pub(crate) fn doctor_language_inventory(
    root: &Path,
    detection: &LanguageDetectionOutcome,
) -> LanguageDetectionOutcome {
    let detected = &detection.languages;
    let claimed = shallow_has_file(root, "jsconfig.json")
        || detected.iter().any(|id| {
            matches!(
                id,
                LanguageId::Rust | LanguageId::TypeScript | LanguageId::JavaScript
            )
        });
    if detection.partial || detected.contains(&LanguageId::Python) || !claimed {
        return detection.clone();
    }
    let mut budget = WalkBudget::new(detection.entry_budget);
    let nested_python =
        !super::python::nested_python_package_roots_bounded(root, &mut || budget.step()).is_empty();
    let languages = LanguageId::ALL
        .into_iter()
        .filter(|id| detected.contains(id) || (*id == LanguageId::Python && nested_python))
        .collect();
    LanguageDetectionOutcome {
        languages,
        partial: budget.partial,
        // Both walks read the same tree.
        entries_visited: budget.visited.max(detection.entries_visited),
        entry_budget: detection.entry_budget,
    }
}

/// Detect which languages have concrete file markers in this workspace.
/// Returns detected `LanguageId`s in a stable order (Rust first, then
/// TypeScript, JavaScript, Python, Perl). Test-only since #16387:
/// production callers use [`detect_languages_with_outcome`] so a partial
/// scan is never read as a complete one.
#[cfg(test)]
pub(crate) fn detect_languages(root: &Path) -> Vec<LanguageId> {
    detect_languages_with_outcome(root).languages
}

/// Detect workspace languages under [`DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES`],
/// returning whether the walk hit its entry budget (#16387).
pub(crate) fn detect_languages_with_outcome(root: &Path) -> LanguageDetectionOutcome {
    detect_languages_with_budget(root, DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES)
}

/// Detect workspace languages under an explicit visited-entry budget (#16387).
pub(crate) fn detect_languages_with_budget(
    root: &Path,
    max_entries: usize,
) -> LanguageDetectionOutcome {
    let mut budget = WalkBudget::new(max_entries);
    if cancellation::checkpoint().is_err() {
        return LanguageDetectionOutcome {
            languages: Vec::new(),
            partial: false,
            entries_visited: 0,
            entry_budget: max_entries,
        };
    }

    let mut found = Vec::new();
    // The root manifest is a fixed marker; `.rs` files are found by the same
    // budgeted, skip-aware shallow walk as the other extensions, so the Rust
    // arm can no longer enumerate an oversized `target-*` or hidden directory
    // outside the entry budget (#17168 review). This is the shallow scope of
    // `rust_markers_at` (root, `src/`, one child level) minus the skipped
    // build/dependency directories.
    let mut rust = root.join("Cargo.toml").exists();
    // #17787: only `tsconfig.json` says the project is TypeScript. A
    // `package.json` (or Deno manifest) with JavaScript source and no
    // TypeScript source is a JavaScript project; with no source found it
    // keeps reading as TypeScript, as before.
    let tsconfig = shallow_has_file(root, "tsconfig.json");
    let web_manifest = has_typescript_config(root);
    let mut typescript = tsconfig;
    let mut javascript = false;
    let mut python = ["pyproject.toml", "setup.py", "setup.cfg", "pytest.ini"]
        .iter()
        .any(|name| shallow_has_file(root, name));

    // With every language known, no extension can change the result. A JS
    // hit alone cannot end the scan because a later TS hit takes precedence.
    if !(rust && typescript && python) {
        any_shallow_extension(root, &mut budget, |extension| {
            match analysis::ts_js_source_kind(extension) {
                Some(analysis::TsJsSourceKind::TypeScript) => typescript = true,
                Some(analysis::TsJsSourceKind::JavaScript) => javascript = true,
                None => {
                    python |= extension == "py";
                    rust |= extension == "rs";
                }
            }
            rust && typescript && python
        });
    }

    if web_manifest && !javascript {
        typescript = true;
    }

    if rust {
        found.push(LanguageId::Rust);
    }
    if typescript {
        found.push(LanguageId::TypeScript);
    } else if javascript {
        found.push(LanguageId::JavaScript);
    }
    if python
        || !nested_python_packages_if_unclaimed(
            root,
            |_| rust || typescript || javascript,
            &mut budget,
        )
        .is_empty()
    {
        found.push(LanguageId::Python);
    }

    // Perl: the same predicate that gates the Perl preview section, so a
    // CPAN layout with modules below `lib/Name/` is detected and a `.t` under
    // `target/` or `target-*` is not. The fixed root markers are checked
    // before the budget gate: a `cpanfile` at the root stays detected even
    // when the walk below it exhausted its entries.
    if has_perl_project_markers(root)
        || (!budget.stopped() && perl_project_detected_bounded(root, &mut budget))
    {
        found.push(LanguageId::Perl);
    }

    LanguageDetectionOutcome {
        languages: found,
        partial: budget.partial,
        entries_visited: budget.visited,
        entry_budget: max_entries,
    }
}

/// Directory names skipped by workspace language-detection and Perl file walks
/// (#16387): hidden directories (`.git`, `.venv`, `.tox`, `.pytest_cache`,
/// `.mypy_cache`, `.ripr`, ...), Cargo build outputs (`target`, `target-*`,
/// `target.*`), and common dependency/cache/build/output trees (`node_modules`,
/// `blib`, `__pycache__`, `venv`, `env`, `site-packages`, `dist`, `build`,
/// `out`, `vendor`).
pub(crate) fn is_skipped_walk_dir_name(name: &str) -> bool {
    name.starts_with('.')
        || name == "target"
        || name.starts_with("target-")
        || name.starts_with("target.")
        || matches!(
            name,
            "node_modules"
                | "blib"
                | "__pycache__"
                | "venv"
                | "env"
                | "site-packages"
                | "dist"
                | "build"
                | "out"
                | "vendor"
        )
}

/// Hidden and build/dependency directories that the language-detection and
/// Perl file walks skip, so vendored or generated files neither inflate counts
/// nor trigger false-positive language detection (#16387).
pub(crate) fn is_skipped_walk_dir(path: &Path) -> bool {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    is_skipped_walk_dir_name(name)
}

/// True for a real directory entry. `DirEntry::file_type` does not follow
/// symlinks, so a `src/loop -> .` link cannot send doctor's walks into an
/// unbounded descent (the other workspace walkers already skip links). An
/// entry whose type cannot be read is not descended. Non-directory entries
/// are counted only when `Path::is_file` holds, so a directory link named
/// `x.pm` is neither descended nor counted as a Perl file.
pub(crate) fn is_walkable_dir(entry: &std::fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_dir())
}

/// True when the workspace has a CPAN build marker or any `.pm`, `.pl` or
/// `.t` file outside skipped directories. One walk that stops at the first
/// hit; `detect_languages` and the Perl preview share this definition.
#[cfg(all(test, unix))]
pub(crate) fn perl_project_detected(root: &Path) -> bool {
    let mut budget = WalkBudget::new(DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES);
    perl_project_detected_bounded(root, &mut budget)
}

fn perl_project_detected_bounded(root: &Path, budget: &mut WalkBudget) -> bool {
    fn any_perl_file(dir: &Path, budget: &mut WalkBudget) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            if !budget.step() {
                return false;
            }
            let path = entry.path();
            if is_walkable_dir(&entry) {
                if !is_skipped_walk_dir(&path) && any_perl_file(&path, budget) {
                    return true;
                }
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("pm" | "pl" | "t")
            ) && path.is_file()
            {
                return true;
            }
        }
        false
    }
    has_perl_project_markers(root) || any_perl_file(root, budget)
}

/// Detect CPAN-style project markers beyond .pm/.pl/.t files: Makefile.PL,
/// Build.PL, cpanfile. These confirm a real CPAN-style project a producer can
/// index.
fn has_perl_project_markers(root: &Path) -> bool {
    ["Makefile.PL", "Build.PL", "cpanfile"]
        .iter()
        .any(|marker| root.join(marker).is_file())
}

#[cfg(test)]
mod javascript_project_tests;
#[cfg(test)]
mod nested_python_tests;
#[cfg(test)]
mod walk_tests;
