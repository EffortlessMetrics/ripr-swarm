//! The verify route of a project installed in the root venv: a uv workspace
//! member (#17535) or a Poetry path dependency of the root (#20823).
//!
//! `uv sync` installs every member of a uv workspace into one environment at
//! the workspace root (`.venv`), and `poetry install` does the same with the
//! root's path dependencies; such a directory has no venv of its own. Moving
//! its verify command into the directory would leave it with PATH `python`,
//! which does not see the installed packages. The command therefore stays
//! root-relative and runs the root venv's interpreter, the route its exposed
//! findings already get. pytest still reads the project's own configuration:
//! it looks for the rootdir among the test path's ancestors first.

use std::path::{Component, Path};

/// Whether the nested project at the root-relative `dir` runs in the root
/// venv: it has no venv of its own, the root has one (`root_venv`), and the
/// root's `pyproject.toml` installs `dir` there.
pub(super) fn runs_in_the_root_venv(root: &Path, dir: &str, root_venv: Option<&str>) -> bool {
    if root_venv.is_none()
        || crate::analysis::python_env::project_venv_python(&root.join(dir)).is_some()
    {
        return false;
    }
    crate::bounded_input::read_metadata_toml(root.join("pyproject.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .is_some_and(|document| {
            is_uv_workspace_member(&document, dir) || is_poetry_path_dependency(&document, dir)
        })
}

/// Whether `[tool.uv.workspace]` has a `members` glob that matches `dir` and
/// no `exclude` glob that does.
fn is_uv_workspace_member(document: &toml::Value, dir: &str) -> bool {
    let Some(workspace) = table_at(document, &["tool", "uv", "workspace"]) else {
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

/// Whether the root's Poetry dependencies name `dir` by `path`, in the main
/// table, the older `dev-dependencies` or a group. `poetry install` skips an
/// optional dependency and an optional group, so those do not count.
fn is_poetry_path_dependency(document: &toml::Value, dir: &str) -> bool {
    let Some(poetry) = table_at(document, &["tool", "poetry"]) else {
        return false;
    };
    let groups = poetry
        .get("group")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(toml::Table::values)
        .filter(|group| !is_optional(group))
        .filter_map(|group| group.get("dependencies"));
    ["dependencies", "dev-dependencies"]
        .into_iter()
        .filter_map(|key| poetry.get(key))
        .chain(groups)
        .filter_map(toml::Value::as_table)
        .flat_map(toml::Table::values)
        // One dependency may list several constraints, each its own table.
        .flat_map(|dependency| match dependency.as_array() {
            Some(constraints) => constraints.as_slice(),
            None => std::slice::from_ref(dependency),
        })
        .filter(|constraint| !is_optional(constraint))
        .filter_map(|constraint| constraint.get("path")?.as_str())
        .any(|path| {
            Path::new(path)
                .components()
                .filter(|part| *part != Component::CurDir)
                .eq(Path::new(dir).components())
        })
}

fn is_optional(value: &toml::Value) -> bool {
    value.get("optional").and_then(toml::Value::as_bool) == Some(true)
}

fn table_at<'a>(document: &'a toml::Value, keys: &[&str]) -> Option<&'a toml::Table> {
    keys.iter()
        .try_fold(document, |value, key| value.get(key))?
        .as_table()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poetry_path_dependency_is_installed_in_the_root_venv() {
        for (manifest, expected) in [
            (
                "[tool.poetry.dependencies]\ninv = {path = \"apps/inv\", develop = true}\n",
                true,
            ),
            (
                "[tool.poetry.dependencies]\ninv = {path = \"./apps/inv/\"}\n",
                true,
            ),
            (
                "[tool.poetry.dev-dependencies]\ninv = {path = \"apps/inv\"}\n",
                true,
            ),
            (
                "[tool.poetry.group.test.dependencies]\ninv = {path = \"apps/inv\"}\n",
                true,
            ),
            (
                "[tool.poetry.dependencies]\ninv = [{version = \"1\", python = \"<3.9\"}, {path = \"apps/inv\"}]\n",
                true,
            ),
            (
                "[tool.poetry.dependencies]\ninv = {path = \"apps/other\"}\n",
                false,
            ),
            (
                "[tool.poetry.dependencies]\ninv = {path = \"apps\"}\n",
                false,
            ),
            ("[tool.poetry.dependencies]\ninv = \"^1.0\"\n", false),
            (
                "[tool.poetry.dependencies]\ninv = {path = \"apps/inv\", optional = true}\n",
                false,
            ),
            (
                "[tool.poetry.group.x]\noptional = true\n[tool.poetry.group.x.dependencies]\ninv = {path = \"apps/inv\"}\n",
                false,
            ),
            ("[project]\nname = \"root\"\n", false),
        ] {
            let read = toml::from_str::<toml::Value>(manifest)
                .map(|document| is_poetry_path_dependency(&document, "apps/inv"));
            assert_eq!(read, Ok(expected), "{manifest}");
        }
    }
}
