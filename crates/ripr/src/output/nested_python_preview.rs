//! Shared nested-Python monorepo disclosure for human, JSON, agent, pilot and
//! LSP projections (#13618, #13761).

use crate::agent::loop_commands::{bound_root_path, root_path_display, shell_arg};
use crate::analysis::PreviewLanguageAdvisory;
use crate::domain::LanguageId;
use crate::terminal_text::single_line;
use std::path::{Path, PathBuf};

/// Machine-readable nested-package facts for one not-enabled Python advisory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NestedPythonDisclosure {
    pub packages: Vec<String>,
    pub packages_with_changes: Vec<String>,
    /// Absolute analysis root joined with the chosen package, forward slashes.
    pub suggested_check_root: Option<String>,
}

impl NestedPythonDisclosure {
    /// Prose appended to the human not-enabled Python note (#13618, #17537).
    pub(crate) fn human_hint(&self) -> Option<String> {
        if self.packages.is_empty() {
            return None;
        }
        let names = quoted_package_names(&self.packages);
        Some(match self.packages_with_changes.as_slice() {
            [] => format!(
                "\nPython packages found below this root: {names}. Pick the one with your changes and pass it as `ripr check --root <package>`.\n"
            ),
            [_package] => {
                let target = self.suggested_check_root.as_ref()?;
                let target = single_line(&shell_arg(target));
                format!(
                    "\nPython packages found below this root: {names}. Or analyze the package with the changed files directly: `ripr check --root {target}`; tests in the other packages are then not read.\n"
                )
            }
            several => {
                let changed = quoted_package_names(several);
                format!(
                    "\nPython packages found below this root: {names}. Your changes are in {changed}; a `--root <package>` run reads one package and none of the others' tests, so enable Python at this root to analyze them together.\n"
                )
            }
        })
    }

    /// Compact lines for `ripr check --format agent` (#13761).
    pub(crate) fn agent_lines(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "preview_python_nested_packages={}\n",
            single_line(&self.packages.join(","))
        ));
        if !self.packages_with_changes.is_empty() {
            out.push_str(&format!(
                "preview_python_nested_changed={}\n",
                single_line(&self.packages_with_changes.join(","))
            ));
        }
        if let Some(root) = self.suggested_check_root.as_ref() {
            out.push_str(&format!(
                "preview_python_check_root={}\n",
                single_line(root)
            ));
        }
        out
    }

    /// Short suffix for LSP recovery / generic-client notices (#13761).
    pub(crate) fn lsp_notice_suffix(&self) -> String {
        if self.packages.is_empty() {
            return String::new();
        }
        let names = quoted_package_names(&self.packages);
        match self.packages_with_changes.as_slice() {
            [] => format!(
                " Nested Python packages below this root: {names}. Use `ripr check --root <package>` on the package with your changes."
            ),
            [package] => {
                let Some(target) = self.suggested_check_root.as_ref() else {
                    return String::new();
                };
                let target = single_line(&shell_arg(target));
                format!(
                    " Nested Python packages: {names}. Or run `ripr check --root {target}` for package `{}` (other packages' tests are then not read).",
                    single_line(package)
                )
            }
            several => {
                let changed = quoted_package_names(several);
                format!(
                    " Nested Python packages: {names}. Your changes are in {changed}; enable Python at this root to analyze them together."
                )
            }
        }
    }
}

/// Build disclosure from a producer advisory and the analysis root.
pub(crate) fn disclosure_from_advisory(
    advisory: &PreviewLanguageAdvisory,
    root: &Path,
) -> Option<NestedPythonDisclosure> {
    if advisory.language != "python" || advisory.enabled || advisory.nested_packages.is_empty() {
        return None;
    }
    Some(disclosure_from_parts(
        root,
        &advisory.nested_packages,
        advisory.nested_python_disclosure_paths(),
        advisory.file_count,
    ))
}

/// Build disclosure from package names and repo-relative changed paths.
pub(crate) fn disclosure_from_parts(
    root: &Path,
    packages: &[String],
    changed_paths: &[String],
    file_count: usize,
) -> NestedPythonDisclosure {
    let packages_with_changes = packages_containing_paths(packages, changed_paths);
    let paths_complete = changed_paths.len() >= file_count;
    let suggested_check_root = (paths_complete && packages_with_changes.len() == 1)
        .then(|| absolute_check_root_display(root, &packages_with_changes[0]));
    NestedPythonDisclosure {
        packages: packages.to_vec(),
        packages_with_changes,
        suggested_check_root,
    }
}

/// The `--root` pilot and language routes should bind for Python at a monorepo
/// root when one nested package clearly holds the changed files.
pub(crate) fn pilot_check_root(analysis_root: &Path, changed_relative_paths: &[String]) -> PathBuf {
    let packages: Vec<String> =
        crate::config::language_detection::nested_python_packages_unclaimed(analysis_root)
            .iter()
            .map(|package| package.to_string_lossy().replace('\\', "/"))
            .collect();
    if packages.is_empty() {
        return analysis_root.to_path_buf();
    }
    let containing = packages_containing_paths(&packages, changed_relative_paths);
    match containing.as_slice() {
        [package] => analysis_root.join(package),
        _ => analysis_root.to_path_buf(),
    }
}

pub(crate) fn packages_containing_paths(
    packages: &[String],
    changed_paths: &[String],
) -> Vec<String> {
    packages
        .iter()
        .filter(|package| {
            let prefix = format!("{package}/");
            changed_paths
                .iter()
                .any(|path| path.starts_with(&prefix) || path.as_str() == package.as_str())
        })
        .cloned()
        .collect()
}

fn absolute_check_root_display(root: &Path, package: &str) -> String {
    root_path_display(&bound_root_path(&root.join(package)))
}

fn quoted_package_names(packages: &[String]) -> String {
    packages
        .iter()
        .map(|package| format!("`{}`", single_line(package)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn relative_path_under_root(root: &Path, path: &Path) -> Option<String> {
    let relative = if path.is_absolute() {
        if let Ok(relative) = path.strip_prefix(root) {
            relative
        } else if root.is_relative() {
            let resolved_root = std::env::current_dir().ok()?.join(root);
            path.strip_prefix(&resolved_root).ok()?
        } else {
            return None;
        }
    } else {
        path
    };
    Some(relative.to_string_lossy().replace('\\', "/"))
}

/// Root-relative changed Python paths for pilot nested `--root` routing (#13761).
pub(crate) fn pilot_route_python_paths(root: &Path, changed_files: &[PathBuf]) -> Vec<String> {
    changed_files
        .iter()
        .filter(|path| crate::analysis::language::route(path) == Some(LanguageId::Python))
        .filter_map(|path| relative_path_under_root(root, path))
        .collect()
}

#[cfg(test)]
mod tests;
