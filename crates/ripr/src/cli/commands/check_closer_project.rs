//! Stderr note when implicit root resolution climbed past a closer project of
//! a language the resolved root does not analyze (#17531).
//!
//! Root selection prefers a Cargo `[workspace]` anywhere above, then the
//! nearest Cargo, JavaScript or uv workspace marker, then the Git top level.
//! A Python package (`py/pkg/pyproject.toml`) or a JavaScript workspace
//! (`js/pnpm-workspace.yaml`, `frontend/nx.json`) below that root is not a
//! root marker, so a run from inside it analyzes the outer root, where its
//! language may not be enabled: the changed files are then reported as not
//! analyzed without naming the directory that would analyze them. The note
//! names that directory and the `--root` spelling that selects it. It never
//! changes which root is analyzed.

use crate::domain::LanguageId;
use std::path::{Path, PathBuf};

/// Files that make a directory a Python project for this note.
const PYTHON_PROJECT_FILES: [&str; 3] = ["pyproject.toml", "setup.py", "setup.cfg"];
/// Files that make a directory a JavaScript or TypeScript project.
const SCRIPT_PROJECT_FILES: [&str; 4] = [
    "pnpm-workspace.yaml",
    "nx.json",
    "package.json",
    "tsconfig.json",
];

/// A project directory the analysis root climbed past.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SkippedProject {
    /// The outermost such directory below the analysis root.
    pub(super) dir: PathBuf,
    /// The marker file found there.
    pub(super) marker: &'static str,
    pub(super) language: LanguageId,
}

/// The outermost directory strictly below `analysis_root` that holds the
/// invocation directory `invocation` and a project marker of a language
/// `enabled` does not hold. Python is checked first, then the
/// JavaScript/TypeScript family (either of those two enabled counts). Both
/// paths are canonical. `None` when `invocation` is not below the root.
pub(super) fn skipped_closer_project(
    invocation: &Path,
    analysis_root: &Path,
    enabled: &[LanguageId],
) -> Option<SkippedProject> {
    if invocation == analysis_root || !invocation.starts_with(analysis_root) {
        return None;
    }
    let below_root = invocation
        .ancestors()
        .take_while(|dir| *dir != analysis_root)
        .collect::<Vec<_>>();
    let script_enabled =
        enabled.contains(&LanguageId::TypeScript) || enabled.contains(&LanguageId::JavaScript);
    let families: [(LanguageId, &[&'static str], bool); 2] = [
        (
            LanguageId::Python,
            &PYTHON_PROJECT_FILES,
            enabled.contains(&LanguageId::Python),
        ),
        (
            LanguageId::TypeScript,
            &SCRIPT_PROJECT_FILES,
            script_enabled,
        ),
    ];
    families
        .into_iter()
        .filter(|(_, _, analyzed)| !analyzed)
        .find_map(|(language, markers, _)| {
            // `below_root` runs from the invocation outward, so the last hit
            // is the outermost project.
            below_root.iter().rev().find_map(|dir| {
                markers
                    .iter()
                    .find(|marker| dir.join(marker).is_file())
                    .map(|marker| SkippedProject {
                        dir: dir.to_path_buf(),
                        marker,
                        language,
                    })
            })
        })
}

/// Whether `ripr check --root dir` would analyze `language`: loads `dir`'s
/// effective configuration the way an explicit `--root` does. An unreadable
/// configuration counts as not analyzing it.
pub(super) fn analyzes_at(dir: &Path, language: LanguageId) -> bool {
    crate::config::load_for_root(dir).is_ok_and(|config| {
        let enabled = config.languages().enabled();
        if language == LanguageId::Python {
            enabled.contains(&LanguageId::Python)
        } else {
            enabled.contains(&LanguageId::TypeScript) || enabled.contains(&LanguageId::JavaScript)
        }
    })
}

/// Every directory strictly below `analysis_root` that holds `invocation`
/// and a marker of `language`'s family, outermost first, with its marker.
fn project_dirs(
    invocation: &Path,
    analysis_root: &Path,
    language: LanguageId,
) -> Vec<(PathBuf, &'static str)> {
    let markers: &[&'static str] = if language == LanguageId::Python {
        &PYTHON_PROJECT_FILES
    } else {
        &SCRIPT_PROJECT_FILES
    };
    let mut dirs = invocation
        .ancestors()
        .take_while(|dir| *dir != analysis_root)
        .filter_map(|dir| {
            markers
                .iter()
                .find(|marker| dir.join(marker).is_file())
                .map(|marker| (dir.to_path_buf(), *marker))
        })
        .collect::<Vec<_>>();
    dirs.reverse();
    dirs
}

/// A shell-neutral `--root` spelling for `dir` relative to `invocation`
/// (`.` or a chain of `..`). `dir` is an ancestor of `invocation`.
fn root_spelling(invocation: &Path, dir: &Path) -> Option<String> {
    let up = invocation.strip_prefix(dir).ok()?.components().count();
    Some(if up == 0 {
        ".".to_string()
    } else {
        vec![".."; up].join("/")
    })
}

/// The stderr line for [`skipped_closer_project`]: the project, the root
/// that does not analyze its language, and what would analyze it.
///
/// `analyzes_at(dir, language)` answers whether `ripr check --root dir`
/// would analyze `language`: the caller loads that directory's effective
/// configuration (#17722 review). An explicit `--root` moves the analysis
/// root but not where `ripr.toml` discovery stops, so a directory that
/// inherits a language list without the language, or that language
/// detection does not recognize, is not offered as the fix. The outermost
/// project directory that would analyze the language is offered; when none
/// would, the note points at the language list instead, or at the missing
/// Cargo feature when this binary has no adapter for the language.
pub(super) fn skipped_closer_project_note(
    invocation: &Path,
    analysis_root: &Path,
    enabled: &[LanguageId],
    analyzes_at: impl Fn(&Path, LanguageId) -> bool,
) -> Option<String> {
    let skipped = skipped_closer_project(invocation, analysis_root, enabled)?;
    let language = match skipped.language {
        LanguageId::Python => "Python",
        _ => "JavaScript/TypeScript",
    };
    let head = format!(
        "ripr: note: `{}` is a {language} project ({}), but the resolved analysis root `{}` does not analyze {language}.",
        crate::output::path::human_path(&skipped.dir),
        skipped.marker,
        crate::output::path::human_path(analysis_root),
    );
    let fix = project_dirs(invocation, analysis_root, skipped.language)
        .into_iter()
        .find(|(dir, _)| analyzes_at(dir, skipped.language));
    Some(match fix {
        Some((dir, _)) if dir == skipped.dir => {
            let relative = root_spelling(invocation, &dir)?;
            format!(
                "{head} Pass `--root {relative}` to analyze that project, or enable the language in the root's ripr.toml."
            )
        }
        Some((dir, _)) => {
            let relative = root_spelling(invocation, &dir)?;
            format!(
                "{head} Pass `--root {relative}` to analyze `{}`, or enable the language in the root's ripr.toml.",
                crate::output::path::human_path(&dir),
            )
        }
        // No `--root` and no `ripr.toml` adds an adapter this binary lacks.
        None if !skipped.language.is_available() => format!(
            "{head} This ripr binary was built without Cargo feature `{}`, so it cannot analyze {language} at any root. Use a ripr binary built with that feature.",
            skipped.language.required_feature()
        ),
        None => format!(
            "{head} `--root` at that project would not analyze it either, because the ripr.toml that governs it does not enable {language}. Add {language} to `[languages] enabled` there, or add a ripr.toml to the project that enables it."
        ),
    })
}

#[cfg(test)]
#[path = "check_closer_project_tests.rs"]
mod tests;
