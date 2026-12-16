//! Static facts about a project virtualenv (`.venv` or `venv`) (#13617,
//! #13801).
//!
//! The Python producer reads them once to choose the interpreter and
//! confidence of the printed pytest verify command
//! (`analysis/language/python/verify_interpreter.rs`). Doctor reads the same
//! facts to check the venv interpreter the verify command names, and probes
//! PATH `python -m pytest` only when no project venv exists.
//! Detection is purely static: nothing from the checkout is executed.

use std::path::Path;

/// What the project virtualenv says about pytest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VenvPytest {
    /// No usable project virtualenv; the PATH `python` is the interpreter.
    NoVenv,
    /// The venv interpreter has pytest installed (version when readable).
    Present(Option<String>),
    /// A venv interpreter exists but pytest is not installed in it.
    Missing,
    /// The venv exists but its layout cannot be read statically (system
    /// site-packages included, ambiguous or absent `lib/python3.X`).
    Unknown,
}

/// Root-relative POSIX path of the project virtualenv interpreter, when one
/// exists. Windows keeps the PATH interpreter.
pub(crate) fn project_venv_python(root: &Path) -> Option<&'static str> {
    if cfg!(windows) {
        return None;
    }
    [".venv/bin/python", "venv/bin/python"]
        .into_iter()
        .find(|rel| root.join(rel).exists())
}

/// `pytest-<digit>...dist-info` yields the version; `pytest-cov` and other
/// distributions do not match.
fn pytest_dist_info_version(name: &str) -> Option<&str> {
    let version = name.strip_prefix("pytest-")?.strip_suffix(".dist-info")?;
    version
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
        .then_some(version)
}

/// The project virtualenv's own `site-packages`, read from `pyvenv.cfg` and
/// the `lib/python3.X` listing. `Err(VenvPytest::NoVenv)` without a venv,
/// `Err(VenvPytest::Unknown)` when the layout cannot be read statically
/// (system site-packages included, ambiguous or absent `lib/python3.X`).
pub(crate) fn project_venv_site_packages(root: &Path) -> Result<std::path::PathBuf, VenvPytest> {
    let Some(python) = project_venv_python(root) else {
        return Err(VenvPytest::NoVenv);
    };
    let venv = root.join(python.split('/').next().unwrap_or(".venv"));
    let cfg =
        crate::bounded_input::read_repository_artifact(venv.join("pyvenv.cfg")).unwrap_or_default();
    let mut cfg_version: Option<String> = None;
    for line in cfg.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key == "include-system-site-packages" && value.eq_ignore_ascii_case("true") {
            return Err(VenvPytest::Unknown);
        }
        if key == "version" || key == "version_info" {
            let mut parts = value.split('.');
            if let (Some(major), Some(minor)) = (parts.next(), parts.next()) {
                cfg_version = Some(format!("python{major}.{minor}"));
            }
        }
    }
    let mut libs: Vec<std::path::PathBuf> = std::fs::read_dir(venv.join("lib"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("python3"))
        .map(|e| e.path())
        .collect();
    libs.sort();
    let lib = match (libs.len(), &cfg_version) {
        (1, _) => libs.pop(),
        (_, Some(want)) => libs.into_iter().find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy() == want.as_str())
        }),
        _ => None,
    };
    lib.map(|lib| lib.join("site-packages"))
        .filter(|site| site.is_dir())
        .ok_or(VenvPytest::Unknown)
}

/// Whether the project virtualenv has pytest installed, read from its
/// `site-packages` listing and `pyvenv.cfg` without running the interpreter.
pub(crate) fn project_venv_pytest(root: &Path) -> VenvPytest {
    let site = match project_venv_site_packages(root) {
        Ok(site) => site,
        Err(fact) => return fact,
    };
    let Ok(entries) = std::fs::read_dir(site) else {
        return VenvPytest::Unknown;
    };
    let mut installed = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(version) = pytest_dist_info_version(name) {
            return VenvPytest::Present(Some(version.to_string()));
        }
        installed |= name == "pytest";
    }
    if installed {
        VenvPytest::Present(None)
    } else {
        VenvPytest::Missing
    }
}

#[cfg(test)]
mod tests;
