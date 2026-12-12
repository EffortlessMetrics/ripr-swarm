//! The verify route of a uv workspace member (#17535).
//!
//! `uv sync` installs every member of a uv workspace into one environment at
//! the workspace root (`.venv`); a member directory has no venv of its own.
//! Moving a member's verify command into the member directory would leave it
//! with PATH `python`, which does not see the workspace packages. The member's
//! command therefore stays root-relative and runs the root venv's
//! interpreter, the route its exposed findings already get. pytest still
//! reads the member's own configuration: it looks for the rootdir among the
//! test path's ancestors first.

use std::path::Path;

/// Whether the nested project at the root-relative `dir` runs in the root
/// venv: it has no venv of its own, the root has one (`root_venv`), and the
/// root's `pyproject.toml` declares a `[tool.uv.workspace]` whose `members`
/// globs match `dir` and whose `exclude` globs do not.
pub(super) fn runs_in_the_root_venv(root: &Path, dir: &str, root_venv: Option<&str>) -> bool {
    root_venv.is_some()
        && crate::analysis::python_env::project_venv_python(&root.join(dir)).is_none()
        && is_uv_workspace_member(root, dir)
}

fn is_uv_workspace_member(root: &Path, dir: &str) -> bool {
    let Some(workspace) = crate::bounded_input::read_metadata_toml(root.join("pyproject.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .and_then(|document| {
            document
                .get("tool")
                .and_then(|tool| tool.get("uv"))
                .and_then(|uv| uv.get("workspace"))
                .filter(|workspace| workspace.is_table())
                .cloned()
        })
    else {
        return false;
    };
    let matches_any = |key: &str| {
        workspace
            .get(key)
            .and_then(toml::Value::as_array)
            .is_some_and(|globs| {
                globs
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .any(|glob| crate::analysis::path_glob::path_glob_matches(glob, dir))
            })
    };
    matches_any("members") && !matches_any("exclude")
}
